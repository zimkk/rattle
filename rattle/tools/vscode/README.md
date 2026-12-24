# Colors for VS Code

This folder is a VS Code extension that colors `.rt` and `.antt` files. It has no code, only grammars.
To install it, link it into VS Code's folder of extensions, and restart VS Code:

```sh
ln -s "$PWD/tools/vscode" ~/.vscode/extensions/rattle-colors
```

`rattle.tmLanguage.json` is a TextMate grammar, which other editors can load too. AnTT text, in clauses, `ghost` code and `prove!`, is colored by AnTT's own grammar, [`antt.tmLanguage.json`](../../../antt/editors/antt.tmLanguage.json). An editor that lacks that one leaves the text plain.

It is written by hand. `words_test` checks that it knows each keyword of `compiler/syntax/src/keyword.rt`, and each word that can start AnTT text.

## Known limits

- It colors by spelling, not by meaning. A name with a capital letter counts as a type, and one before a `(` as a function.
- While a clause has no closing brace, the code after it is colored as AnTT.
- It doesn't color the `{}` in a format string.
