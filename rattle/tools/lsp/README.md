# The language server for `.rt` files

`rattle_lsp` speaks the language server protocol on its standard input and output, so that editors can show what the compiler's parser and [the formatter](../format/README.md) know. For `.antt` files, use `antt lsp`.

```sh
bazel build //tools/lsp/cli:rattle_lsp
```

| It gives | What that has |
|---|---|
| Diagnostics | Every syntax error, in the compiler's words, as you type. A function's body shows one at a time. |
| Document symbols | The items, with their members, fields and variants. An `impl` is named as it is written, without its generic parameters. |
| Definition | Where a variable, a parameter, a label, an item or a member is declared, if that is in the same file. |
| Formatting | The same as `rattle_format`. A file with a syntax error is left as it is. |

## Editors

In Neovim 0.11 or later, with the path to the built program:

```lua
vim.filetype.add({ extension = { rt = 'rattle' } })
vim.lsp.config('rattle', { cmd = { '/path/to/rattle_lsp' }, filetypes = { 'rattle' } })
vim.lsp.enable('rattle')
```

In Helix, in `languages.toml`:

```toml
[language-server.rattle]
command = "/path/to/rattle_lsp"

[[language]]
name = "rattle"
scope = "source.rattle"
file-types = ["rt"]
language-servers = ["rattle"]
```

## Known limits

- It knows one file at a time, and only its syntax. So it has no types, no hovers and no completion, and it doesn't check proofs.
- Without types, it finds a field or a method only after `self.`, in a path such as `Point::new`, or in a literal or a pattern of its type. A path from `crate` isn't followed.
- It doesn't know a variable that a macro's arguments declare, as in `matches!(x, Some(y) if y > 1)`. It doesn't look into format strings such as `"{x}"` either. A lone name in a pattern counts as a variable unless it has a capital.
- It doesn't look into the AnTT text of contracts and ghost code, or into a macro's rules and arguments.
- An item in a function's body isn't in the outline.
- An editor sends the whole text at each change, and the server parses all of it.
