// Copyright 2026 Anthropic PBC
// SPDX-License-Identifier: Apache-2.0

// An enum, by itself, after a `char` in a struct, behind a pointer and in a callback.

typedef enum { RED, GREEN = 5, BLUE, NONE = -2 } Color;
typedef struct { char depth; Color color; } Pixel;

Color next(Color it) { return it == RED ? GREEN : it == GREEN ? BLUE : NONE; }

int number(Color it) { return it; }

Pixel painted(Pixel it, Color color) { return (Pixel){it.depth + 1, color}; }

void fill(Color *to, unsigned long count, Color with) {
  for (unsigned long index = 0; index < count; index++) to[index] = with;
}

Color applied(Color (*to)(Color), Color it) { return to(it); }
