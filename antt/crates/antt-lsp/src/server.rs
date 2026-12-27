// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

//! The request loop and the open-document store.

use crate::framing::{read_message, write_message};
use crate::position::LineIndex;
use antt_ide::{Analysis, DefSite, FrontEnd, ReadFile, Severity, TokenKind};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};

/// JSON-RPC error codes the server uses.
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_REQUEST: i64 = -32600;
const INVALID_PARAMS: i64 = -32602;
const SERVER_NOT_INITIALIZED: i64 = -32002;
const INTERNAL_ERROR: i64 = -32603;
const REQUEST_FAILED: i64 = -32803;

/// A request's failure: the JSON-RPC error code and message.
type RpcError = (i64, String);

/// Why a document's text arrives ([`Server::update`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cause {
    Opened,
    Changed,
    Saved,
}

/// One open document: the editor's text and what the front end made of it.
struct Document {
    text: String,
    analysis: Option<Box<dyn Analysis>>,
    /// The analysis that was made for the last hover or jump which `analysis` could not answer.
    asked: Option<Box<dyn Analysis>>,
    /// The files the analysis read that the last published diagnostics said had changed on disk,
    /// each as the message named it ([`describe`]).
    said_changed: Vec<String>,
    /// Whether the text has changed since the document was opened or last saved. An edited
    /// document's text was analyzed when the edit arrived, so its save analyzes it again only if a
    /// file it read has changed since; the save of an unedited one always asks for a reload.
    edited: bool,
}

pub struct Server<'f> {
    front_ends: &'f [&'f dyn FrontEnd],
    docs: HashMap<String, Document>,
    initialized: bool,
    /// Whether the client takes the symbols of a document as a tree.
    nests_symbols: bool,
    shutdown: bool,
    /// When the files the open documents' analyses read were last checked for changes on disk.
    looked: Option<std::time::Instant>,
    /// The least time between two such checks ([`Server::stale_imports`]): an editor sends a
    /// message at every keystroke, and a document can read hundreds of files.
    look_every: std::time::Duration,
}

/// Writes `line` and a newline on standard error (the editor's output pane) in one write.
/// `eprintln!` panics if that write fails, which would end the session, so
/// `clippy::print_stderr` denies it outside tests. A failure here is dropped: the log is an aside.
fn log(line: std::fmt::Arguments<'_>) {
    let _ = std::io::stderr()
        .lock()
        .write_all(format!("{line}\n").as_bytes());
}

/// [`FrontEnd::analyze_near`], unless the `last` analysis was long. A panic (a bug in a front end) must not end the session or leave the document unregistered: it becomes the document's one diagnostic.
fn analyzed(
    f: &dyn FrontEnd,
    (path, text): (&str, &str),
    near: (u32, bool),
    last: Option<&dyn Analysis>,
) -> Box<dyn Analysis> {
    let analyze = || match last.is_some_and(|it| it.is_long_again(near.1)) {
        true => f.analyze(path, text),
        false => f.analyze_near(path, text, near.0, near.1),
    };
    let failed = |payload: Box<dyn std::any::Any + Send>| {
        let what = (payload.downcast_ref::<String>().map(String::as_str))
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("(no message)");
        let name = f.name();
        log(format_args!(
            "antt lsp: {path}: the {name} front end panicked: {what}"
        ));
        Box::new(Failed(format!(
            "internal error while analyzing this file ({name} front end): {what}"
        ))) as Box<dyn Analysis>
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(analyze)).unwrap_or_else(failed)
}

/// Serve until `exit` (or end of input). `Ok(true)` if `shutdown` preceded `exit` — the
/// process exit code the protocol prescribes follows from it.
pub fn run(
    input: &mut impl BufRead,
    output: &mut impl Write,
    front_ends: &[&dyn FrontEnd],
) -> io::Result<bool> {
    let mut server = Server::new(front_ends);
    while let Some(body) = read_message(input)? {
        let msg: Value = match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => {
                let err = error_response(Value::Null, -32700, &format!("parse error: {e}"));
                write_message(output, &err)?;
                continue;
            }
        };
        if msg.get("method").and_then(Value::as_str) == Some("exit") {
            return Ok(server.shutdown);
        }
        // one message's failure — a panic anywhere below, the checker included — costs that
        // message, not the editor session: a request gets InternalError; a notification has nothing to
        // answer, so the editor is asked to show the words
        let id = msg.get("id").cloned();
        let outs = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            server.handle(msg)
        })) {
            Ok(outs) => outs,
            Err(p) => {
                let what = p
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| p.downcast_ref::<&str>().copied())
                    .unwrap_or("(no message)");
                log(format_args!("antt lsp: internal error (panic): {what}"));
                match id {
                    Some(id) => vec![error_response(
                        id,
                        INTERNAL_ERROR,
                        &format!("internal error: {what}"),
                    )],
                    None => vec![show_error(&format!(
                        "antt lsp: internal error: {what}. That is a bug in the tool, not a mistake in your source. What the editor shows of the file may be out of date until its next change"
                    ))],
                }
            }
        };
        for out in outs {
            write_message(output, &out)?;
        }
    }
    Ok(server.shutdown)
}

impl<'f> Server<'f> {
    pub fn new(front_ends: &'f [&'f dyn FrontEnd]) -> Server<'f> {
        Server {
            front_ends,
            docs: HashMap::new(),
            initialized: false,
            nests_symbols: false,
            shutdown: false,
            looked: None,
            look_every: std::time::Duration::from_secs(1),
        }
    }

    /// Sets the least time between two checks of the files the open documents read (one second by
    /// default).
    pub fn looking_every(mut self, d: std::time::Duration) -> Server<'f> {
        self.look_every = d;
        self
    }

    /// One incoming message; the messages to send in reply (a response, notifications, both or
    /// neither).
    pub fn handle(&mut self, msg: Value) -> Vec<Value> {
        let method = msg.get("method").and_then(Value::as_str).map(str::to_owned);
        // a save has just written a file, so the check below does not wait out its interval
        let saved = method.as_deref() == Some("textDocument/didSave");
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let mut out = match (method, id) {
            (Some(m), Some(id)) => self.request(&m, id, params),
            (Some(m), None) => self.notification(&m, params),
            // a response to something we sent (we send no requests) or junk: ignore
            (None, _) => Vec::new(),
        };
        // no file is watched, so every message is a chance to check the files the documents read
        if self.initialized && !self.shutdown {
            out.extend(self.stale_imports(saved));
        }
        out
    }

    fn request(&mut self, method: &str, id: Value, params: Value) -> Vec<Value> {
        if !self.initialized && method != "initialize" {
            return vec![error_response(
                id,
                SERVER_NOT_INITIALIZED,
                "not initialized",
            )];
        }
        if self.shutdown {
            return vec![error_response(id, INVALID_REQUEST, "shut down")];
        }
        let result = match method {
            "initialize" if self.initialized => Err((
                INVALID_REQUEST,
                "initialize was already received".to_owned(),
            )),
            "initialize" => {
                self.initialized = true;
                let symbols = &params["capabilities"]["textDocument"]["documentSymbol"];
                self.nests_symbols = symbols["hierarchicalDocumentSymbolSupport"] == true;
                Ok(self.capabilities())
            }
            "shutdown" => {
                self.shutdown = true;
                Ok(Value::Null)
            }
            "textDocument/semanticTokens/full" => self.semantic_tokens(&params),
            "textDocument/hover" => self.hover(&params),
            "textDocument/definition" => self.definition(&params),
            "textDocument/references" => self.references(&params),
            "textDocument/completion" => self.completion(&params),
            "textDocument/prepareRename" => self.prepare_rename(&params),
            "textDocument/rename" => self.rename(&params),
            "textDocument/documentHighlight" => self.highlights(&params),
            "textDocument/documentSymbol" => self.symbols(&params),
            "textDocument/formatting" => self.formatting(&params),
            _ => Err((METHOD_NOT_FOUND, format!("no such method: {method}"))),
        };
        vec![match result {
            Ok(v) => json!({"jsonrpc": "2.0", "id": id, "result": v}),
            Err((code, msg)) => error_response(id, code, &msg),
        }]
    }

    fn notification(&mut self, method: &str, params: Value) -> Vec<Value> {
        // the protocol: notifications before `initialize` are dropped
        if !self.initialized {
            return Vec::new();
        }
        match method {
            "textDocument/didOpen" => {
                let doc = &params["textDocument"];
                match (doc["uri"].as_str(), doc["text"].as_str()) {
                    (Some(uri), Some(text)) => self.update(uri, text.to_owned(), Cause::Opened),
                    _ => Vec::new(),
                }
            }
            // full-document sync: the last change carries the whole text
            "textDocument/didChange" => {
                let uri = params["textDocument"]["uri"].as_str();
                let text = params["contentChanges"]
                    .as_array()
                    .and_then(|cs| cs.last())
                    .and_then(|c| c["text"].as_str());
                match (uri, text) {
                    (Some(uri), Some(text)) => self.update(uri, text.to_owned(), Cause::Changed),
                    _ => Vec::new(),
                }
            }
            "textDocument/didSave" => {
                let uri = params["textDocument"]["uri"].as_str();
                // with includeText the editor sends the saved text; otherwise re-run on ours
                let text = params["text"]
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| uri.and_then(|u| self.docs.get(u)).map(|d| d.text.clone()));
                match (uri, text) {
                    (Some(uri), Some(text)) => self.update(uri, text, Cause::Saved),
                    _ => Vec::new(),
                }
            }
            "textDocument/didClose" => match params["textDocument"]["uri"].as_str() {
                Some(uri) => {
                    self.docs.remove(uri);
                    vec![publish_diagnostics(uri, Vec::new())]
                }
                None => Vec::new(),
            },
            // initialized, $/cancelRequest, $/setTrace, workspace/didChangeConfiguration, …
            _ => Vec::new(),
        }
    }

    fn capabilities(&self) -> Value {
        let legend: Vec<&str> = TokenKind::ALL.iter().map(|k| token_type_name(*k)).collect();
        json!({
            "capabilities": {
                "positionEncoding": "utf-16",
                // `save` is what makes an editor send didSave at all
                "textDocumentSync": {"openClose": true, "change": 1, "save": true},
                "hoverProvider": true,
                "definitionProvider": true,
                "completionProvider": {"triggerCharacters": ["."]},
                "referencesProvider": true,
                "renameProvider": {"prepareProvider": true},
                "documentHighlightProvider": true,
                "documentSymbolProvider": true,
                "documentFormattingProvider": true,
                "semanticTokensProvider": {
                    "legend": {"tokenTypes": legend, "tokenModifiers": []},
                    "full": true
                }
            },
            "serverInfo": {"name": "antt", "version": env!("CARGO_PKG_VERSION")}
        })
    }

    /// Store the text, analyze it with the front end that handles this path, publish what it
    /// found. A file no front end handles is stored (so later requests do not fail) but not
    /// analyzed.
    fn update(&mut self, uri: &str, text: String, cause: Cause) -> Vec<Value> {
        // the same text as last analyzed: nothing to do, unless this is a save that reloads (of an
        // unedited document, or of one that read a file which has changed on disk since)
        if let Some(d) = self.docs.get_mut(uri)
            && d.text == text
        {
            let reload = cause == Cause::Saved
                && (!d.edited
                    || (d.analysis.as_mut()).is_some_and(|a| !a.changed_files().is_empty()));
            if cause == Cause::Saved {
                d.edited = false;
            }
            if !reload {
                return Vec::new();
            }
        }
        let path = uri_to_path(uri);
        let front_end = self.front_ends.iter().find(|f| f.handles(&path, &text));
        if !self.docs.contains_key(uri) {
            // one line per document on stderr (the editor's output pane), so that "why is this
            // file not analyzed" has an answer
            match front_end {
                Some(f) => log(format_args!("antt lsp: {path}: {} front end", f.name())),
                None => log(format_args!(
                    "antt lsp: {path}: no front end reads this file"
                )),
            }
        }
        let before = self.docs.get(uri).map_or("", |it| &it.text);
        let edited = before.bytes().zip(text.bytes()).take_while(|(a, b)| a == b);
        let near = (edited.count() as u32, false);
        let last = self.docs.get(uri).and_then(|it| it.analysis.as_deref());
        let analysis = front_end.map(|f| analyzed(*f, (&path, &text), near, last));
        // no changed files to report yet: one written while the analysis ran is found by a later
        // check (`stale_imports`)
        let out = match &analysis {
            Some(a) => vec![publish_diagnostics(
                uri,
                diagnostics_json(uri, &text, a.as_ref(), &[]),
            )],
            None => Vec::new(),
        };
        self.docs.insert(
            uri.to_owned(),
            Document {
                text,
                analysis,
                asked: None,
                said_changed: Vec::new(),
                edited: cause == Cause::Changed,
            },
        );
        out
    }

    /// Publishes again the diagnostics of each open document for which a file has changed on disk
    /// since it was analyzed, with the entries that [`diagnostics_json`] adds for such files.
    /// Analyses nothing, and sends nothing for a document whose changed files are the ones last
    /// reported. Does nothing within `look_every` of the last check, unless `whatever_the_interval`.
    fn stale_imports(&mut self, whatever_the_interval: bool) -> Vec<Value> {
        let now = std::time::Instant::now();
        if !whatever_the_interval
            && (self.looked).is_some_and(|at| now.duration_since(at) < self.look_every)
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (uri, doc) in &mut self.docs {
            doc.asked.take_if(|it| !it.changed_files().is_empty());
            let Some(a) = &mut doc.analysis else { continue };
            let changed = a.changed_files();
            // compared in the message's own words, so a changed file that is then deleted, or comes
            // back, is reported again
            let paths: Vec<String> = changed.iter().map(describe).collect();
            if paths != doc.said_changed {
                out.push(publish_diagnostics(
                    uri,
                    diagnostics_json(uri, &doc.text, a.as_ref(), &changed),
                ));
                doc.said_changed = paths;
            }
        }
        // (taken after the check, which reads every file: one that takes longer than the interval is still followed by a pause)
        self.looked = Some(std::time::Instant::now());
        out
    }

    fn doc(&self, params: &Value) -> Result<(&Document, &dyn Analysis), RpcError> {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .ok_or((INVALID_PARAMS, "missing textDocument.uri".to_owned()))?;
        let doc = self
            .docs
            .get(uri)
            .ok_or((INVALID_REQUEST, format!("{uri} is not open")))?;
        match &doc.analysis {
            Some(a) => Ok((doc, a.as_ref())),
            None => Err((INVALID_REQUEST, format!("no antt front end reads {uri}"))),
        }
    }

    /// As [`Server::doc`], but a document that is open and merely not analyzed (no front end reads
    /// it) is `None` — "no answer" — rather than a failed request the editor would report.
    fn doc_or_none(&self, params: &Value) -> Result<Option<(&Document, &dyn Analysis)>, RpcError> {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .ok_or((INVALID_PARAMS, "missing textDocument.uri".to_owned()))?;
        match self.docs.get(uri) {
            None => Err((INVALID_REQUEST, format!("{uri} is not open"))),
            Some(doc) => Ok(doc.analysis.as_ref().map(|a| (doc, a.as_ref()))),
        }
    }

    /// As [`Server::doc_or_none`], with the request's place and an analysis that has the answers there.
    fn doc_at(
        &mut self,
        params: &Value,
    ) -> Result<Option<(&Document, &dyn Analysis, u32)>, RpcError> {
        let Some((doc, analysis)) = self.doc_or_none(params)? else {
            return Ok(None);
        };
        let at = Self::offset(doc, params)?;
        let far = !analysis.answers_at(at);
        let uri = params["textDocument"]["uri"].as_str().expect("it is open");
        let doc = self.docs.get_mut(uri).expect("it is open");
        if far && !doc.asked.as_ref().is_some_and(|it| it.answers_at(at)) {
            let path = uri_to_path(uri);
            let f = (self.front_ends.iter()).find(|f| f.handles(&path, &doc.text));
            let last = doc.analysis.as_deref();
            doc.asked = f.map(|f| analyzed(*f, (&path, &doc.text), (at, true), last));
        }
        let analysis = if far { &doc.asked } else { &doc.analysis };
        Ok(analysis.as_deref().map(|it| (&*doc, it, at)))
    }

    fn offset(doc: &Document, params: &Value) -> Result<u32, RpcError> {
        let p = &params["position"];
        match (p["line"].as_u64(), p["character"].as_u64()) {
            (Some(l), Some(c)) => Ok(LineIndex::new(&doc.text).offset(l as u32, c as u32) as u32),
            _ => Err((INVALID_PARAMS, "missing position".to_owned())),
        }
    }

    /// The tokens, in the protocol's relative encoding: five integers per token (line delta,
    /// start delta — from the previous token on the same line — length, type index, modifier
    /// bits), lengths in UTF-16 units. A token spanning lines (a block comment) is split per
    /// line, since clients need not support multi-line tokens.
    fn semantic_tokens(&self, params: &Value) -> Result<Value, RpcError> {
        let (doc, analysis) = match self.doc(params) {
            Ok(x) => x,
            // a document nobody analyzes has no tokens rather than an error
            Err((INVALID_REQUEST, _)) => return Ok(json!({"data": []})),
            Err(e) => return Err(e),
        };
        let idx = LineIndex::new(&doc.text);
        let text = doc.text.as_str();
        let mut data: Vec<u32> = Vec::new();
        let (mut prev_line, mut prev_col) = (0u32, 0u32);
        // a cursor so that columns are counted incrementally along a line, not from its start
        // for every token (a printed core file has very long lines)
        let (mut cur_off, mut cur_col, mut cur_line) = (0usize, 0u32, 0u32);
        let mut col_at = |line: u32, line_start: usize, off: usize| -> u32 {
            if line != cur_line || off < cur_off {
                (cur_off, cur_col, cur_line) = (line_start, 0, line);
            }
            cur_col += text[cur_off..off]
                .chars()
                .map(|c| c.len_utf16() as u32)
                .sum::<u32>();
            cur_off = off;
            cur_col
        };
        let mut tokens = analysis.tokens();
        tokens.sort_by_key(|t| t.span.start);
        let mut prev_end = 0u32;
        for t in tokens {
            // the front end promises disjoint tokens; one that breaks the promise is dropped
            // rather than encoded into a negative delta
            debug_assert!(t.span.start >= prev_end, "overlapping token {t:?}");
            if t.span.is_empty() || t.span.start < prev_end {
                continue;
            }
            prev_end = t.span.end;
            let l0 = idx.line_of(t.span.start as usize) as u32;
            // the last line the token has text on: a token ending exactly at a line start does
            // not reach into that line
            let mut l1 = idx.line_of(t.span.end as usize) as u32;
            if l1 > l0 && idx.line_span(l1 as usize).0 == t.span.end as usize {
                l1 -= 1;
            }
            for line in l0..=l1 {
                let (ls, le) = idx.line_span(line as usize);
                let s = (t.span.start as usize).max(ls);
                let e = (t.span.end as usize).min(le);
                if e <= s || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
                    continue;
                }
                let c0 = col_at(line, ls, s);
                let c1 = col_at(line, ls, e);
                let dl = line - prev_line;
                let dc = if dl == 0 { c0 - prev_col } else { c0 };
                data.extend([dl, dc, c1 - c0, t.kind.index(), 0]);
                prev_line = line;
                prev_col = c0;
            }
        }
        Ok(json!({"data": data}))
    }

    fn hover(&mut self, params: &Value) -> Result<Value, RpcError> {
        let Some((doc, analysis, offset)) = self.doc_at(params)? else {
            return Ok(Value::Null);
        };
        let Some(h) = analysis.hover(offset) else {
            return Ok(Value::Null);
        };
        let idx = LineIndex::new(&doc.text);
        let (declared, instantiated) = h.shown();
        let mut md = format!("```antt\n{declared}\n```");
        if let Some(inst) = &instantiated {
            md += &format!("\n\nat this use:\n```antt\n{inst}\n```");
        }
        if let Some(cx) = &h.context {
            md += &format!("\n\ncontext:\n```antt\n{cx}\n```");
        }
        if let Some(doc) = &h.doc {
            md += &format!("\n\n{doc}");
        }
        Ok(json!({
            "contents": {"kind": "markdown", "value": md},
            "range": idx.range_json(h.span.start as usize, h.span.end as usize),
        }))
    }

    fn definition(&mut self, params: &Value) -> Result<Value, RpcError> {
        let Some((doc, analysis, offset)) = self.doc_at(params)? else {
            return Ok(Value::Null);
        };
        let uri = params["textDocument"]["uri"]
            .as_str()
            .expect("checked by doc()");
        // Location[]: one per candidate site (an overloaded constructor has several until the
        // elaborator picks one); null when there is none
        let idx = LineIndex::new(&doc.text);
        let locations: Vec<Value> = (analysis.definition(offset).into_iter())
            .filter_map(|site| match site {
                DefSite::ThisFile(span) => Some(
                    json!({"uri": uri, "range": idx.range_json(span.start as usize, span.end as usize)}),
                ),
                DefSite::OtherFile { path, span } => {
                    // another file's positions need its text: read it, best effort
                    let range = match std::fs::read_to_string(&path) {
                        Ok(text) => {
                            LineIndex::new(&text).range_json(span.start as usize, span.end as usize)
                        }
                        Err(_) => {
                            json!({"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}})
                        }
                    };
                    Some(json!({"uri": path_to_uri(&path), "range": range}))
                }
                // (there is no file for an editor to open)
                DefSite::BuiltIn { .. } | DefSite::Built { .. } => None,
            })
            .collect();
        if locations.is_empty() {
            return Ok(Value::Null);
        }
        Ok(Value::Array(locations))
    }

    /// `textDocument/references`: each place that has a binding site in common with the name at the request's place, in the document and in the files that may
    /// write the name ([`FrontEnd::files_naming`]) by the projects of all open documents. Only a file whose text holds the name, or another name that a file
    /// searched so far gives the same thing (`from m use f as g`), is analyzed. An open document is searched as the editor has it, any other file as the
    /// disk does. `null` where there is no such name. An error if the files cannot be listed: an answer that lacks some would read as "no use there".
    fn references(&mut self, params: &Value) -> Result<Value, RpcError> {
        let declarations_too = params["context"]["includeDeclaration"] != false;
        let mut found: Vec<Value> = Vec::new();
        let searched = self.search(params, &mut |file| {
            let idx = LineIndex::new(file.text);
            let uses = (file.uses.iter()).filter(|it| declarations_too || !it.declares);
            found.extend(uses.map(|it| {
                let range = idx.range_json(it.at.start as usize, it.at.end as usize);
                json!({"uri": file.uri, "range": range})
            }));
            Ok(())
        })?;
        Ok(searched.map_or(Value::Null, |()| Value::Array(found)))
    }

    /// The files that may write a name which an analysis of the file `own_path` leads to `sites`, by the projects of all open documents.
    fn files_naming(&self, own_path: &str, sites: &[DefSite]) -> Result<Vec<String>, RpcError> {
        let mut open: Vec<String> = self.docs.keys().map(|it| uri_to_path(it)).collect();
        open.sort();
        let mut files = Vec::new();
        for site in sites {
            let declared = match site {
                DefSite::ThisFile(_) => Some(own_path),
                DefSite::OtherFile { path, .. } => Some(path.as_str()),
                DefSite::BuiltIn { .. } | DefSite::Built { .. } => None,
            };
            files.extend(declared.map(str::to_owned));
            for path in &open {
                if let Some(f) = self.front_ends.iter().find(|f| f.handles(path, "")) {
                    let listed = f.files_naming(path, declared);
                    files.extend(listed.map_err(|why| (REQUEST_FAILED, why))?);
                }
            }
        }
        Ok(files)
    }

    /// What a search for `names` needs of each of `files`, a path and a text, in their order. The last one is read on this thread, by the front end that holds
    /// what it made, and the others side by side if the front end can. `None`: no front end reads the file.
    fn read(
        &self,
        files: &[(String, std::borrow::Cow<'_, str>)],
        names: &Names,
    ) -> Vec<Option<Read>> {
        let front_end = |at: usize| {
            let (path, text) = &files[at];
            self.front_ends.iter().position(|f| f.handles(path, text))
        };
        let mut all: Vec<Option<Read>> = files.iter().map(|_| None).collect();
        let Some(last) = files.len().checked_sub(1) else {
            return all;
        };
        for (which, f) in self.front_ends.iter().enumerate() {
            let mut its = Vec::from_iter((0..last).filter(|at| front_end(*at) == Some(which)));
            // (the longest first, so that none of them is begun when the others are over)
            its.sort_by_key(|at| std::cmp::Reverse(files[*at].1.len()));
            let done = std::sync::Mutex::new(Vec::new());
            let one = |f: &dyn FrontEnd, n: usize| {
                let (path, text) = &files[its[n]];
                let read = Read::by(f, (path, text), names);
                let mut done = done
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                done.push((its[n], read));
            };
            if !f.side_by_side(its.len(), &one) {
                (0..its.len()).for_each(|n| one(*f, n));
            }
            for (at, read) in done
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
            {
                all[at] = Some(read);
            }
        }
        let (path, text) = &files[last];
        all[last] = front_end(last).map(|f| Read::by(self.front_ends[f], (path, text), names));
        all
    }

    /// The search of [`Server::references`]: hands each file that it analyzes to `take`. `None`: no name stands at the request's place.
    fn search(
        &mut self,
        params: &Value,
        take: &mut dyn FnMut(&SearchedFile<'_>) -> Result<(), RpcError>,
    ) -> Result<Option<()>, RpcError> {
        let Some((_, analysis, offset)) = self.doc_at(params)? else {
            return Ok(None);
        };
        let sites = analysis.definition(offset);
        let token = (analysis.tokens().into_iter())
            .rfind(|t| t.span.start <= offset && offset <= t.span.end);
        let (Some(token), false) = (token, sites.is_empty()) else {
            return Ok(None);
        };
        let own_path = uri_to_path(params["textDocument"]["uri"].as_str().expect("it is open"));
        let doc = self.doc(params)?.0;
        let mut texts = Texts::of(&self.docs);
        let mut names = Names::default();
        for site in &sites {
            match site {
                DefSite::ThisFile(span) => names.add(text_at(&doc.text, *span)),
                DefSite::OtherFile { path, span } => {
                    let text = std::fs::read_to_string(path).unwrap_or_default();
                    names.add(text_at(&text, *span));
                }
                DefSite::BuiltIn { text, span, .. } => names.add(text_at(text, *span)),
                DefSite::Built { .. } => {}
            }
        }
        // (an operator's part is no name, but its declaration has been read above. A module's site is its file, where its name does not stand)
        if names.0.is_empty() || token.kind != TokenKind::OperatorPart {
            names.add(text_at(&doc.text, token.span));
        }
        let wanted: Vec<Place> = (sites.iter().cloned())
            .map(|it| texts.place(&own_path, &doc.text, it))
            .collect();

        // what is bound inside a declaration is written nowhere else
        let is_local = is_local(token.kind);
        let mut files = vec![own_path.clone()];
        if !is_local {
            files.extend(self.files_naming(&own_path, &sites)?);
        }
        let is_unsaved = !is_local && wanted.iter().any(|it| matches!(it, Place::Unsaved(..)));
        // (one file by several paths, as two projects may name it, is one)
        let mut seen = std::collections::HashSet::new();
        files.retain(|it| seen.insert(texts.real(it)));
        // (a front end may hold what the last analysis made, for the next one of the same file: the user goes on in this one)
        files.rotate_left(1);

        // each pass searches the files that hold a name found since they were last passed over
        loop {
            let known = names.0.len();
            let mut left = Vec::new();
            let mut now = Vec::new();
            for path in std::mem::take(&mut files) {
                let Some(text) = texts.current(&path) else {
                    continue;
                };
                match path == own_path || names.are_in(&text) {
                    true => now.push((path, text)),
                    false => left.push(path),
                }
            }
            for ((path, text), read) in now.iter().zip(self.read(&now, &names)) {
                let Some(read) = read else {
                    continue;
                };
                let mut uses = Vec::new();
                for (t, here) in &read.tokens {
                    let declares = here.contains(&DefSite::ThisFile(t.span));
                    let is_sure = here.len() == 1;
                    let mut places = (here.iter()).map(|it| texts.place(path, text, it.clone()));
                    if !places.any(|it| wanted.contains(&it)) {
                        continue;
                    }
                    if t.kind != TokenKind::OperatorPart {
                        names.add(text_at(text, t.span));
                    }
                    uses.push(Use {
                        at: t.span,
                        declares,
                        is_sure,
                    });
                }
                take(&SearchedFile {
                    uri: &texts.uri(path),
                    path,
                    text,
                    read: &read,
                    uses,
                    is_unsaved,
                })?;
            }
            files = left;
            if names.0.len() == known {
                return Ok(Some(()));
            }
        }
    }

    /// `textDocument/completion`: the names that can be written at the request's place, in the front end's order. Each replaces what is written of it so far, and
    /// that part is matched against all of the name, for an editor that has another idea of where a word begins (`filter-map`, `List.map`, `ℕ`).
    fn completion(&self, params: &Value) -> Result<Value, RpcError> {
        let Some((doc, _)) = self.doc_or_none(params)? else {
            return Ok(Value::Null);
        };
        let at = Self::offset(doc, params)?;
        let path = uri_to_path(params["textDocument"]["uri"].as_str().expect("it is open"));
        let f = (self.front_ends.iter()).find(|f| f.handles(&path, &doc.text));
        let Some(offered) = f.and_then(|f| f.names_to_write(&path, &doc.text, at)) else {
            return Ok(Value::Null);
        };
        let (start, end) = (offered.written.start as usize, offered.written.end as usize);
        let range = LineIndex::new(&doc.text).range_json(start, end);
        let item = |(at, (name, kind)): (usize, &(String, TokenKind))| {
            json!({
                "label": name,
                "kind": completion_kind(*kind),
                "sortText": format!("{at:06}"),
                "filterText": name,
                "textEdit": {"range": range, "newText": name},
            })
        };
        Ok(offered.names.iter().enumerate().map(item).collect())
    }

    /// What a rename at the request's place would change: the name's stretch there and the name. `Err` where a name cannot be renamed, with the reason.
    fn renamed(&mut self, params: &Value) -> Result<Renamed, RpcError> {
        let no = |why: &str| Err((REQUEST_FAILED, why.to_owned()));
        let own_path = uri_to_path(params["textDocument"]["uri"].as_str().unwrap_or_default());
        let front_ends = self.front_ends;
        let Some((doc, analysis, offset)) = self.doc_at(params)? else {
            return no("no antt front end reads this file");
        };
        let sites = analysis.definition(offset);
        let token = (analysis.tokens().into_iter())
            .rfind(|t| t.span.start <= offset && offset <= t.span.end);
        let (Some(token), [site]) = (token, &sites[..]) else {
            return no(match sites.len() {
                0 => "there is no name here that antt can follow to its declaration",
                _ => {
                    "this name may mean several things here, and antt cannot tell which one to rename"
                }
            });
        };
        if token.kind == TokenKind::Module {
            return no(
                "a module is named by its file: rename the file, and the lines that name it",
            );
        }
        let there;
        let (text, span) = match site {
            DefSite::ThisFile(span) => (&*doc.text, *span),
            DefSite::OtherFile { path, span } => {
                there = std::fs::read_to_string(path).unwrap_or_default();
                (&*there, *span)
            }
            DefSite::BuiltIn { .. } | DefSite::Built { .. } => {
                return no("this is declared in no file of yours, so its name cannot be changed");
            }
        };
        let name = text_at(text, span).unwrap_or_default();
        let front_end = (front_ends.iter()).find(|f| f.handles(&own_path, &doc.text));
        if !front_end.is_some_and(|f| f.is_plain_name(name)) {
            return no(
                "antt renames plain names only: not an operator with places for its arguments, nor a name written between `«` and `»`",
            );
        }
        let written = text_at(&doc.text, token.span).unwrap_or_default();
        match name_in(written, name) {
            Some(from) => {
                let start = token.span.start as usize + from;
                Ok(Renamed {
                    at: antt_ide::Span::new(start, start + name.len()),
                    name: name.to_owned(),
                    site: site.clone(),
                    is_local: is_local(token.kind),
                })
            }
            None => Err((
                REQUEST_FAILED,
                format!(
                    "`{written}` is another name for `{name}` here: rename it at its declaration, or change the `as` on the line that brings it"
                ),
            )),
        }
    }

    /// `textDocument/prepareRename`: the stretch that the editor lets the user change.
    fn prepare_rename(&mut self, params: &Value) -> Result<Value, RpcError> {
        let Renamed { at: span, name, .. } = self.renamed(params)?;
        let doc = self.doc(params)?.0;
        let range = LineIndex::new(&doc.text).range_json(span.start as usize, span.end as usize);
        Ok(json!({"range": range, "placeholder": name}))
    }

    /// The file that declares `what`, and the names of the declaration's own parts (a data type's constructors, a record's fields).
    fn parts_of(
        &self,
        own_path: &str,
        params: &Value,
        what: &Renamed,
    ) -> Result<(std::path::PathBuf, Vec<String>), RpcError> {
        let names = |analysis: &dyn Analysis, span| {
            let outline = analysis.outline();
            let it = outline.iter().position(|it| it.name_span == span);
            (outline.iter())
                .filter(|part| it.is_some() && part.parent.map(|p| p as usize) == it)
                .map(|part| part.name.clone())
                .collect()
        };
        match &what.site {
            DefSite::OtherFile { path, span } => {
                let text = std::fs::read_to_string(path).unwrap_or_default();
                let f = self.front_ends.iter().find(|f| f.handles(path, &text));
                let parts =
                    f.map(|f| names(&*analyzed(*f, (path, &text), (0, false), None), *span));
                Ok((real(path), parts.unwrap_or_default()))
            }
            DefSite::ThisFile(span) => Ok((real(own_path), names(self.doc(params)?.1, *span))),
            DefSite::BuiltIn { .. } | DefSite::Built { .. } => Ok(Default::default()),
        }
    }

    /// `textDocument/rename`: the new name in each place that [`Server::references`] finds under the old one. A place where another name stands for it
    /// (`from m use f as g`) stays. All or nothing: `Err`, and no edit, if the new name is already written where the old one is used, since the two could
    /// then be mixed up, or if the old one is written where antt cannot tell what it means.
    fn rename(&mut self, params: &Value) -> Result<Value, RpcError> {
        let failed = |why: String| (REQUEST_FAILED, why);
        let new = params["newName"].as_str().unwrap_or_default().to_owned();
        let own_path = uri_to_path(params["textDocument"]["uri"].as_str().unwrap_or_default());
        let what = self.renamed(params)?;
        let old = what.name.as_str();
        let f = self.front_ends.iter().find(|f| f.handles(&own_path, ""));
        if !f.is_some_and(|f| f.is_plain_name(&new)) {
            return Err(failed(format!("`{new}` cannot be a name here")));
        }
        if new == old {
            return Ok(json!({"changes": {}}));
        }
        let (old_names, new_names) = (Names(vec![old.to_owned()]), Names(vec![new.clone()]));

        // what is bound inside a declaration matters in that one alone, but for the labels of arguments that others give to it by name
        let (mut region, mut of) = (None, Names::default());
        if what.is_local {
            let (doc, analysis) = self.doc(params)?;
            let outline = analysis.outline();
            let around =
                (outline.iter()).find(|it| it.parent.is_none() && it.span.contains(what.at.start));
            if let Some(around) = around {
                region = Some(around.span);
                let inside = outline
                    .iter()
                    .filter(|it| around.span.contains(it.name_span.start));
                inside.for_each(|it| of.add(Some(&it.name)));
            }
            let label = (old_names
                .places_in(&doc.text, &analysis.tokens())
                .into_iter())
            .find(|at| is_label(&doc.text, (*at, old), &of));
            let mut found = label.map(|at| (own_path.clone(), doc.text.clone(), at));
            let mut texts = Texts::of(&self.docs);
            for path in self.files_naming(&own_path, std::slice::from_ref(&what.site))? {
                if found.is_some() {
                    break;
                }
                // (its own has been looked through)
                if texts.real(&path) == texts.real(&own_path) {
                    continue;
                }
                let text = texts.current(&path).unwrap_or_default();
                if of.0.is_empty() || of.are_in(&text) {
                    let mut places = text.match_indices(old).map(|(at, _)| at as u32);
                    let label = places.find(|at| is_label(&text, (*at, old), &of));
                    found = label.map(|at| (path, text.clone().into_owned(), at));
                }
            }
            if let Some((path, text, at)) = found {
                let line = LineIndex::new(&text).line_of(at as usize) + 1;
                return Err(failed(format!(
                    "`{old}` at {path}:{line} may be a label for this argument, which antt cannot follow, so it renames nothing"
                )));
            }
        }

        // the name also stands before those of its parts, as in `List.nil`, where a use of the part is all that antt records
        let (home, parts) = self.parts_of(&own_path, params, &what)?;
        let is_a_module = home.file_stem().is_some_and(|it| it == old);

        let mut changes = serde_json::Map::new();
        let mut declared = false;
        self.search(params, &mut |file| {
            let idx = LineIndex::new(file.text);
            let place = |at: u32| format!("{}:{}", file.path, idx.line_of(at as usize) + 1);
            if file.is_unsaved {
                return Err(failed(format!("the declaration of `{old}` was edited since {} was saved, and other files are read by what is saved: save it first", file.path)));
            }
            let matters = |at: &u32| region.is_none_or(|it| it.contains(*at));
            let tokens = Vec::from_iter(file.read.tokens.iter().map(|(t, _)| *t));
            let mut before_a_part: Vec<u32> = Vec::new();
            for at in old_names.places_in(file.text, &tokens) {
                if !matters(&at) {
                    continue;
                }
                let mut written = file.read.written.iter();
                let sites = written.find(|it| it.0 == at).map_or(&[][..], |it| &it.1);
                // (such as a use in a declaration that has an error)
                if sites.is_empty() {
                    return Err(failed(format!("antt cannot tell what `{old}` at {} means, so it renames nothing", place(at))));
                }
                let end = at + old.len() as u32;
                let whole = tokens.iter().find(|t| t.span.contains(at)).map(|t| t.span);
                let Some(whole) = whole.filter(|it| end < it.end) else {
                    continue;
                };
                let behind = text_at(file.text, antt_ide::Span { start: end, ..whole });
                let part = behind.unwrap_or_default().trim_start_matches('.');
                let is_home = |site: &DefSite| match site {
                    DefSite::ThisFile(_) => real(file.path) == home,
                    DefSite::OtherFile { path, .. } => real(path) == home,
                    _ => false,
                };
                if !(parts.iter().any(|it| it == part) && sites.iter().any(is_home)) {
                    continue;
                }
                if is_a_module {
                    return Err(failed(format!("`{old}` at {} may be the module of that name, so antt renames nothing", place(at))));
                }
                before_a_part.push(at);
            }
            if file.uses.is_empty() && before_a_part.is_empty() {
                return Ok(());
            }
            let taken = new_names.places_in(file.text, &tokens).into_iter().find(matters);
            if let Some(at) = taken {
                return Err(failed(format!("`{new}` is already written at {}, so the two could be mixed up", place(at))));
            }
            let mut starts = before_a_part;
            for it in &file.uses {
                let written = text_at(file.text, it.at).unwrap_or_default();
                let Some(from) = name_in(written, old) else {
                    continue;
                };
                if !it.is_sure {
                    return Err(failed(format!("`{old}` at {} may mean several things, so antt renames nothing", place(it.at.start))));
                }
                declared |= it.declares;
                starts.push(it.at.start + from as u32);
            }
            starts.sort_unstable();
            let edits = Vec::from_iter(starts.iter().map(|at| {
                let range = idx.range_json(*at as usize, *at as usize + old.len());
                json!({"range": range, "newText": new})
            }));
            if !edits.is_empty() {
                changes.insert(file.uri.to_owned(), Value::Array(edits));
            }
            Ok(())
        })?;
        if !declared {
            return Err(failed(format!(
                "the declaration of `{old}` is not where it was when this file was read: save the files and try again"
            )));
        }
        Ok(json!({"changes": changes}))
    }

    /// `textDocument/documentHighlight`: each place in the document that has a binding site in common with the name at the
    /// request's place, the declaration itself (a write, to the protocol) among them. `null` where there is no such name. It
    /// analyzes nothing beyond what a jump from that place would. So the use of a field in a declaration that has no types
    /// yet is missing ([`Analysis::answers_at`]), and an overloaded constructor there stands for each that it may be.
    fn highlights(&mut self, params: &Value) -> Result<Value, RpcError> {
        let Some((doc, analysis, offset)) = self.doc_at(params)? else {
            return Ok(Value::Null);
        };
        let sites = analysis.definition(offset);
        if sites.is_empty() {
            return Ok(Value::Null);
        }
        let idx = LineIndex::new(&doc.text);
        let highlights: Vec<Value> = (analysis.tokens().into_iter())
            .filter(|t| (analysis.definition(t.span.start).iter()).any(|it| sites.contains(it)))
            .map(|t| {
                let declares = sites.contains(&DefSite::ThisFile(t.span));
                json!({
                    "range": idx.range_json(t.span.start as usize, t.span.end as usize),
                    "kind": if declares { 3 } else { 2 },
                })
            })
            .collect();
        Ok(Value::Array(highlights))
    }

    /// `textDocument/documentSymbol`: the front end's outline, as a tree, or as a list for a client that takes no tree.
    fn symbols(&self, params: &Value) -> Result<Value, RpcError> {
        let Some((doc, analysis)) = self.doc_or_none(params)? else {
            return Ok(Value::Null);
        };
        let idx = LineIndex::new(&doc.text);
        let range = |s: antt_ide::Span| idx.range_json(s.start as usize, s.end as usize);
        let outline = analysis.outline();
        if !self.nests_symbols {
            let uri = &params["textDocument"]["uri"];
            let flat = outline.iter().map(|s| {
                let mut it = json!({
                    "name": s.name,
                    "kind": symbol_kind(s.kind),
                    "location": {"uri": uri, "range": range(s.span)},
                });
                if let Some(parent) = s.parent {
                    it["containerName"] = outline[parent as usize].name.as_str().into();
                }
                it
            });
            return Ok(flat.collect());
        }
        // JSON is written by a recursion, so what lies deeper than this stands beside its parent
        const DEEPEST: usize = 64;
        let mut depths: Vec<usize> = Vec::with_capacity(outline.len());
        let mut parents: Vec<Option<usize>> = Vec::with_capacity(outline.len());
        for s in &outline {
            let parent = match s.parent.map(|it| it as usize) {
                Some(it) if depths[it] == DEEPEST => parents[it],
                it => it,
            };
            depths.push(parent.map_or(0, |it| depths[it] + 1));
            parents.push(parent);
        }
        // (from the last to the first, so that each has all its children when it goes to its parent)
        let mut children: Vec<Vec<Value>> = vec![Vec::new(); outline.len()];
        let mut top = Vec::new();
        for (at, s) in outline.iter().enumerate().rev() {
            let mut below = std::mem::take(&mut children[at]);
            below.reverse();
            let it = json!({
                "name": s.name,
                "kind": symbol_kind(s.kind),
                "range": range(s.span),
                "selectionRange": range(s.name_span),
                "children": below,
            });
            parents[at]
                .map_or(&mut top, |it| &mut children[it])
                .push(it);
        }
        top.reverse();
        Ok(Value::Array(top))
    }

    /// `textDocument/formatting`: the front end's canonical form of the whole document as one edit
    /// replacing all of it — or no edits when the text is already canonical, and `null` when the
    /// front end has no formatter or the text does not parse (the editor then leaves the buffer
    /// alone; the parse error is already a diagnostic). Any other refusal is an error that says why.
    /// The request's options are ignored: the canonical form has none (`docs/tooling.md`, "The formatter").
    fn formatting(&self, params: &Value) -> Result<Value, RpcError> {
        let uri = params["textDocument"]["uri"]
            .as_str()
            .ok_or((INVALID_PARAMS, "missing textDocument.uri".to_owned()))?;
        let doc = self
            .docs
            .get(uri)
            .ok_or((INVALID_REQUEST, format!("{uri} is not open")))?;
        let path = uri_to_path(uri);
        let Some(front_end) = self.front_ends.iter().find(|f| f.handles(&path, &doc.text)) else {
            return Ok(Value::Null);
        };
        let formatted = (front_end.format(&path, &doc.text))
            .map_err(|why| (REQUEST_FAILED, format!("not formatted: {why}")))?;
        Ok(match formatted {
            None => Value::Null,
            Some(out) if out == doc.text => json!([]),
            Some(out) => {
                let idx = LineIndex::new(&doc.text);
                json!([{"range": idx.range_json(0, doc.text.len()), "newText": out}])
            }
        })
    }
}

/// The protocol's `SymbolKind` for a declaration of this kind.
fn symbol_kind(kind: TokenKind) -> u32 {
    match kind {
        TokenKind::Module => 2,
        TokenKind::Field => 8,
        TokenKind::DataType => 10,
        TokenKind::Ruleset => 14,
        TokenKind::Constructor => 22,
        TokenKind::Record => 23,
        _ => 12,
    }
}

/// The diagnostics of `analysis` as the protocol wants them; then an entry `Caught` for each panic that the front end caught
/// and went on from ([`Analysis::caught`]), at the top of the document, since it has no place of its own; then the entries for
/// `changed` ([`Analysis::changed_files`]). `ImportChanged`: one at each import, and one shared entry for the
/// modules with no import there. `ProjectChanged`: the project file.
fn diagnostics_json(
    uri: &str,
    text: &str,
    analysis: &dyn Analysis,
    changed: &[ReadFile],
) -> Vec<Value> {
    let idx = LineIndex::new(text);
    let mut diags: Vec<Value> = analysis
        .diagnostics()
        .into_iter()
        .map(|d| {
            let mut j = json!({
                "range": idx.range_json(d.span.start as usize, d.span.end as usize),
                "severity": match d.severity {
                    Severity::Error => 1,
                    Severity::Warning => 2,
                    Severity::Information => 3,
                },
                "source": "antt",
                "code": d.kind,
                "message": d.message,
            });
            // LSP's DiagnosticRelatedInformation: places in this same document
            if !d.related.is_empty() {
                j["relatedInformation"] = (d.related.iter())
                    .map(|r| {
                        json!({
                            "location": {
                                "uri": uri,
                                "range": idx.range_json(
                                    r.span.start as usize,
                                    r.span.end as usize,
                                ),
                            },
                            "message": r.message,
                        })
                    })
                    .collect::<Vec<_>>()
                    .into();
            }
            j
        })
        .collect();
    let entry = |span: antt_ide::Span, code: &str, message: String| {
        json!({
            "range": idx.range_json(span.start as usize, span.end as usize),
            "severity": 3,
            "source": "antt",
            "code": code,
            "message": message,
        })
    };
    let top = antt_ide::Span::visible(text, 0, 0);
    for c in analysis.caught() {
        let mut caught = entry(
            top,
            "Caught",
            format!(
                "an internal check of the tool failed while this file was analyzed, and the analysis went on: some of its answers may be missing. That is a bug in the tool, not a mistake in your source. Please report it, with the file, to the tool's owners. In `{}` of module `{}`, during `{}`: {}",
                c.declaration, c.module, c.during, c.what
            ),
        );
        caught["severity"] = 2.into();
        diags.push(caught);
    }
    let mut through: Vec<&ReadFile> = Vec::new();
    for f in changed {
        match f {
            ReadFile::Module { import: None, .. } => through.push(f),
            ReadFile::Module {
                import: Some(at), ..
            } => {
                let message = import_changed_message(&describe(f), 0);
                diags.push(entry(*at, "ImportChanged", message));
            }
            ReadFile::Project { .. } => {
                diags.push(entry(top, "ProjectChanged", project_changed_message(f)));
            }
        }
    }
    // the modules with no import here: one entry for them all, at
    // the top of the document, naming the first few
    if !through.is_empty() {
        let mut named: Vec<String> = through.iter().take(3).map(|f| describe(f)).collect();
        if through.len() > named.len() {
            named.push(format!("{} more", through.len() - named.len()));
        }
        let message = import_changed_message(&named.join(", "), through.len());
        diags.push(entry(top, "ImportChanged", message));
    }
    diags
}

/// A changed file as a message names it: its module or that it is the project file, its path, and
/// whether it is still there.
fn describe(f: &ReadFile) -> String {
    let gone = |path: &str| match std::path::Path::new(path).exists() {
        true => "",
        false => ", no longer on disk",
    };
    match f {
        ReadFile::Module { name, path, .. } => format!("`{name}` ({path}{})", gone(path)),
        // ("now": it need not be the file that the analysis read)
        ReadFile::Project { path: Some(path) } => match gone(path) {
            "" => format!("the project file (now {path}), or one that it mounts,"),
            gone => format!("the project file ({path}{gone})"),
        },
        ReadFile::Project { path: None } => "the project file".to_owned(),
    }
}

/// What a document is told about files it read that no longer hold what was read: `which` names
/// them ([`describe`]); `through`: how many they are when the document does not import them itself
/// (0 for the one module at an import).
fn import_changed_message(which: &str, through: usize) -> String {
    let what = match through {
        0 => format!("module {which} has"),
        1 => format!("module {which}, which this document depends on, has"),
        _ => format!("modules that this document depends on, {which}, have"),
    };
    out_of_date(&format!(
        "{what} changed on disk since this document was analyzed"
    ))
}

/// What a document is told about its project file `f`, which has changed.
fn project_changed_message(f: &ReadFile) -> String {
    out_of_date(&format!(
        "{} has changed since this document was analyzed",
        describe(f)
    ))
}

/// `what` has happened; what follows from it for the document, and what to do.
fn out_of_date(what: &str) -> String {
    format!(
        "{what}, so the errors, hovers and definitions shown here may be out of date: save the document, even unchanged, to analyze it again"
    )
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// Asks the editor to show `message` as an error: for what has no request to answer and no document to mark.
fn show_error(message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "window/showMessage",
        "params": {"type": 1, "message": message}
    })
}

fn publish_diagnostics(uri: &str, diagnostics: Vec<Value>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "textDocument/publishDiagnostics",
        "params": {"uri": uri, "diagnostics": diagnostics}
    })
}

/// The LSP semantic-token type each kind is shown as: standard types where one fits (so every
/// theme colors them), antt-specific ones — declared in the extension's package.json with a
/// standard supertype — where none does.
pub fn token_type_name(k: TokenKind) -> &'static str {
    match k {
        TokenKind::Keyword => "keyword",
        TokenKind::Comment => "comment",
        TokenKind::Number => "number",
        TokenKind::String => "string",
        TokenKind::Variable => "variable",
        TokenKind::Binder => "parameter",
        TokenKind::Definition => "function",
        TokenKind::Constructor => "enumMember",
        TokenKind::DataType => "type",
        TokenKind::Record => "struct",
        TokenKind::Field => "property",
        TokenKind::Projection => "property",
        TokenKind::Level => "typeParameter",
        TokenKind::Dimension => "interval",
        TokenKind::Cofibration => "cofibration",
        TokenKind::Hole => "hole",
        TokenKind::OperatorPart => "operator",
        TokenKind::Module => "namespace",
        // (a set's name is replaced by its list before a tactic runs, as a macro is expanded)
        TokenKind::Ruleset => "macro",
    }
}

/// `file:///a/b%20c.antt` → `/a/b c.antt`; anything else is returned unchanged (the front end
/// only looks at the extension).
pub fn uri_to_path(uri: &str) -> String {
    let Some(rest) = uri.strip_prefix("file://") else {
        return uri.to_owned();
    };
    let bytes = rest.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(h) = u8::from_str_radix(
                std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                16,
            )
        {
            out.push(h);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| rest.to_owned())
}

pub fn path_to_uri(path: &str) -> String {
    let mut s = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s += &format!("%{b:02X}");
        }
    }
    s
}

/// The protocol's `CompletionItemKind` for a name.
fn completion_kind(kind: TokenKind) -> u32 {
    match kind {
        TokenKind::Definition | TokenKind::OperatorPart => 3,
        TokenKind::Constructor => 4,
        TokenKind::Field | TokenKind::Projection => 5,
        TokenKind::Module => 9,
        TokenKind::DataType => 13,
        TokenKind::Keyword => 14,
        TokenKind::Ruleset => 21,
        TokenKind::Record => 22,
        TokenKind::Level => 25,
        _ => 6,
    }
}

/// The part of `text` at `span`; `None` if the text, read again since, has no such place.
fn text_at(text: &str, span: antt_ide::Span) -> Option<&str> {
    text.get(span.start as usize..span.end as usize)
}

/// Whether a name of this kind is bound inside a declaration, so that its uses stand in its file.
fn is_local(kind: TokenKind) -> bool {
    use TokenKind::{Binder, Cofibration, Dimension, Level, Variable};
    matches!(kind, Variable | Binder | Level | Dimension | Cofibration)
}

/// Whether the word `name` at `at` is the label of a named argument, `f {name = a}`, of something that `of` names, as far as the text tells: one of them
/// stands before it with no empty line between. `of` empty: of anything.
fn is_label(text: &str, (at, name): (u32, &str), of: &Names) -> bool {
    let (before, behind) = (&text[..at as usize], &text[at as usize + name.len()..]);
    let paragraph = before.rfind("\n\n").map_or(before, |it| &before[it..]);
    before.trim_end().ends_with('{')
        && behind.trim_start().starts_with('=')
        && (of.0.is_empty() || of.are_in(paragraph))
}

/// What a rename is to change.
struct Renamed {
    /// the name at the request's place
    at: antt_ide::Span,
    name: String,
    site: DefSite,
    is_local: bool,
}

/// Where `name` begins in `written`, a token that names it: at the end, behind what qualifies it. `None` for a token that is another name for the same thing.
fn name_in(written: &str, name: &str) -> Option<usize> {
    let before = written.strip_suffix(name)?;
    (before.is_empty() || before.ends_with('.')).then_some(before.len())
}

/// A file that [`Server::search`] has analyzed.
struct SearchedFile<'f> {
    uri: &'f str,
    path: &'f str,
    text: &'f str,
    read: &'f Read,
    uses: Vec<Use>,
    /// whether the name is declared in what was edited since a save, so that a use in another file is not found
    is_unsaved: bool,
}

/// A place in it where the name that is looked for, or another name for the same thing, is written.
struct Use {
    at: antt_ide::Span,
    declares: bool,
    /// whether it can mean nothing else
    is_sure: bool,
}

/// The names under which a search looks for one thing, each as the longest part of it that a use writes in one piece: `[[` for `[[◌]]`.
#[derive(Default)]
struct Names(Vec<String>);

impl Names {
    /// The part of `name`, less what qualifies it: `f` of `m.f`, and of the projection `.f`.
    fn part(name: &str) -> &str {
        let part = name.split('◌').rev().max_by_key(|it| it.len());
        let part = part.unwrap_or(name);
        match part.rsplit_once('.') {
            Some((_, last)) if !last.is_empty() => last,
            _ => part,
        }
    }
    fn add(&mut self, name: Option<&str>) {
        let part = Names::part(name.unwrap_or(""));
        if !part.is_empty() && !self.has(part) {
            self.0.push(part.to_owned());
        }
    }
    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|it| it == Names::part(name))
    }
    /// Where `text` writes one of the names as a whole word, outside comments and quoted texts. (A word that leads nowhere is not among `tokens`, the text's.)
    fn places_in(&self, text: &str, tokens: &[antt_ide::Token]) -> Vec<u32> {
        let parts = |c: char| c.is_whitespace() || "(){}⦃⦄.;,@\"«»".contains(c);
        let whole = |at: usize, name: &str| {
            text[..at].chars().next_back().is_none_or(parts)
                && text[at + name.len()..].chars().next().is_none_or(parts)
        };
        let is_quiet =
            |t: &antt_ide::Token| matches!(t.kind, TokenKind::Comment | TokenKind::String);
        let mut quiet = Vec::from_iter(tokens.iter().filter(|t| is_quiet(t)));
        quiet.sort_by_key(|t| t.span.start);
        let is_read = |at: &u32| {
            let next = quiet.partition_point(|t| t.span.start <= *at);
            !quiet[..next].last().is_some_and(|t| t.span.contains(*at))
        };
        (self.0.iter())
            .flat_map(|name| text.match_indices(name.as_str()))
            .filter(|(at, name)| whole(*at, name))
            .map(|(at, _)| at as u32)
            .filter(is_read)
            .collect()
    }
    fn are_in(&self, text: &str) -> bool {
        self.0.iter().any(|it| text.contains(it.as_str()))
    }
}

/// An analysis of a file that says of each place where one of `names` is written what it leads to. A front end may know that of most names from an analysis
/// near one place; where it does not (a field's use, a constructor that several data types have), the whole file is analyzed.
fn searched(f: &dyn FrontEnd, (path, text): (&str, &str), names: &Names) -> Box<dyn Analysis> {
    let near = analyzed(f, (path, text), (0, false), None);
    let unsaid = (names.places_in(text, &near.tokens()).into_iter())
        .any(|at| !near.answers_at(at) && near.definition(at).len() != 1);
    if !unsaid {
        return near;
    }
    let whole = std::panic::AssertUnwindSafe(|| f.analyze(path, text));
    std::panic::catch_unwind(whole).unwrap_or(near)
}

/// What a search needs of a file's analysis, as data that one thread can hand to another.
struct Read {
    /// each with where it leads
    tokens: Vec<(antt_ide::Token, Vec<DefSite>)>,
    /// each place where one of the names is written ([`Names::places_in`]), with where it leads
    written: Vec<(u32, Vec<DefSite>)>,
}

impl Read {
    fn by(f: &dyn FrontEnd, (path, text): (&str, &str), names: &Names) -> Read {
        let analysis = searched(f, (path, text), names);
        let tokens = analysis.tokens();
        let written = (names.places_in(text, &tokens).into_iter())
            .map(|at| (at, analysis.definition(at)))
            .collect();
        let tokens = (tokens.into_iter())
            .map(|t| (t, analysis.definition(t.span.start)))
            .collect();
        Read { tokens, written }
    }
}

/// A binding site, the same from whichever file a search comes to it.
#[derive(PartialEq, Eq)]
enum Place {
    /// in a file, as the disk has it
    OnDisk(std::path::PathBuf, antt_ide::Span),
    /// in the text of an open document that is not on disk yet, so that no other file can lead there
    Unsaved(std::path::PathBuf, antt_ide::Span),
    /// in no file
    Nowhere(DefSite),
}

/// The file itself, behind links; the path as it is if there is no such file.
fn real(path: &str) -> std::path::PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.into())
}

/// The files of one search: the open documents' texts and the disk's.
struct Texts<'d> {
    /// the open documents, each with its URI, by [`Texts::real`]
    open: HashMap<std::path::PathBuf, (&'d str, &'d str)>,
    real: HashMap<String, std::path::PathBuf>,
    /// of an open document: how many bytes its text has in common with the disk's at the beginning, how many more at the end, and by how many the
    /// disk's is longer
    edits: HashMap<std::path::PathBuf, (usize, usize, i64)>,
}

impl<'d> Texts<'d> {
    fn of(docs: &'d HashMap<String, Document>) -> Texts<'d> {
        let mut texts = Texts {
            open: HashMap::new(),
            real: HashMap::new(),
            edits: HashMap::new(),
        };
        for (uri, doc) in docs {
            let real = texts.real(&uri_to_path(uri));
            texts.open.insert(real, (uri, &doc.text));
        }
        texts
    }

    /// [`real`], asked of the disk once.
    fn real(&mut self, path: &str) -> std::path::PathBuf {
        if let Some(real) = self.real.get(path) {
            return real.clone();
        }
        let real = real(path);
        self.real.insert(path.to_owned(), real.clone());
        real
    }

    /// The text to search: the editor's, if it has the file open.
    fn current(&mut self, path: &str) -> Option<std::borrow::Cow<'d, str>> {
        let real = self.real(path);
        match self.open.get(&real) {
            Some((_, text)) => Some((*text).into()),
            None => std::fs::read_to_string(path).ok().map(Into::into),
        }
    }

    /// The URI by which the editor calls the file.
    fn uri(&mut self, path: &str) -> String {
        let real = self.real(path);
        if let Some((uri, _)) = self.open.get(&real) {
            return (*uri).to_owned();
        }
        // (a library that a project mounts at `../lib` is named so. The folder is resolved and not the file, which may be a link)
        let path = std::path::Path::new(path);
        let climbs = path.components().any(|it| it.as_os_str() == "..");
        let folder = path.parent().filter(|_| climbs);
        let folder = folder.and_then(|it| std::fs::canonicalize(it).ok());
        let place = folder.and_then(|it| Some(it.join(path.file_name()?)));
        path_to_uri(&place.as_deref().unwrap_or(path).to_string_lossy())
    }

    /// The place of `site`, which an analysis of `text` as the file `path` gave. An analysis reads the files that it imports from disk. So a place in an
    /// unsaved text is counted as the disk has it: what stands before the edit stays, and what stands behind it is moved.
    fn place(&mut self, path: &str, text: &str, site: DefSite) -> Place {
        let span = match site {
            DefSite::ThisFile(span) => span,
            DefSite::OtherFile { path, span } => return Place::OnDisk(self.real(&path), span),
            site => return Place::Nowhere(site),
        };
        let real = self.real(path);
        if !self.open.contains_key(&real) {
            return Place::OnDisk(real, span);
        }
        let (before, behind, longer) = *self.edits.entry(real.clone()).or_insert_with(|| {
            let saved = std::fs::read_to_string(path).unwrap_or_default();
            let same = |(a, b): &(u8, u8)| a == b;
            let before = text.bytes().zip(saved.bytes()).take_while(same).count();
            let behind = (text.bytes().rev().zip(saved.bytes().rev()))
                .take(text.len().min(saved.len()) - before)
                .take_while(same)
                .count();
            (before, behind, saved.len() as i64 - text.len() as i64)
        });
        if span.end as usize <= before {
            return Place::OnDisk(real, span);
        }
        if (span.start as usize) < text.len() - behind {
            return Place::Unsaved(real, span);
        }
        let moved = |at: u32| (i64::from(at) + longer) as usize;
        Place::OnDisk(
            real,
            antt_ide::Span::new(moved(span.start), moved(span.end)),
        )
    }
}

/// The analysis of a document whose front end panicked: one diagnostic, nothing else.
struct Failed(String);

impl Analysis for Failed {
    fn tokens(&self) -> Vec<antt_ide::Token> {
        Vec::new()
    }
    fn definition(&self, _offset: u32) -> Vec<antt_ide::DefSite> {
        Vec::new()
    }
    fn hover(&self, _offset: u32) -> Option<antt_ide::Hover> {
        None
    }
    fn diagnostics(&self) -> Vec<antt_ide::Diagnostic> {
        vec![antt_ide::Diagnostic {
            span: antt_ide::Span { start: 0, end: 0 },
            severity: Severity::Error,
            kind: "Internal".to_owned(),
            message: self.0.clone(),
            related: Vec::new(),
        }]
    }
}
