// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

// The name in an import is looked for in the module that the rest of the path leads to.

mod shapes {
    pub struct Circle;
    struct Hidden;
}

use shapes::{Cricle, Hiden};
use std::{collections::{BTreeMap, HashMpa}, tread};

fn main() {}
