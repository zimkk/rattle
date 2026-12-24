# process

Starts other programs, with the names and methods of Rust's `std::process`.

```rattle
use process::{Command, Stdio};

let output = Command::new("sort").arg("-r").stdin(file).output()?;
let mut child = Command::new("cat").stdin(Stdio::piped()).spawn()?;
```

`std` can't do this. Its system calls are those of [the model of Linux](../../logic/linux/calls/src/Calls.antt) that a verdict relies on, which is about one process that runs one program, so it has no `fork` or `execve`. This crate calls foreign code instead, and only a program that uses it needs that code. [`host.rs`](host.rs) passes each request on to Rust's own `std::process`, so a `PATH` lookup, a failed `exec` and the reset of signals work as in Rust.

A program needs `cc_deps = []`, which links it with libc and Rust's std, as [the C interface](../../compiler/backend/abi/ffi/README.md#building) says:

```starlark
rattle_binary(
    name = "app",
    cc_deps = [],
    proved = False,
    deps = ["@rattle//library/process", "@rattle//library/std"],
)
```

The crate also has the rest of `std::process`, such as `exit` and `ExitCode`, so in ported code only the `use` changes. `ExitStatusExt` is in `process::unix`.

## What is proved

The Rattle code is proved safe, if each function of `host.rs` is safe to call. Nothing says what a program does, or that it was started. Whatever starts, waits for or ends one is `#[unconfined]`, so a claim about a program's IO can't use it.

## What is missing

- `CommandExt` and `ChildExt`, so there is no `exec`, `pre_exec`, `arg0`, `uid` or `process_group`.
- `Command`'s `get_` methods.
- Vectored reads and writes on a child's pipes go one buffer at a time.
