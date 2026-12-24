#!/bin/bash
# Copyright 2026 Anthropic PBC
# SPDX-License-Identifier: Apache-2.0

# words_test.sh GRAMMAR KEYWORDS GLANCE. Fails if the grammar's keywords aren't the lexer's, or if it
# lacks a word that can start AnTT text.
set -euo pipefail
export LC_ALL=C

# section NAME NEXT: the part of the grammar's repository from one rule to another.
section() {
  sed -n "/^    \"$1\": {/,/^    \"$2\": {/p" "$grammar"
}

grammar=$1
colored=$(section keywords macros | grep -oE '\(\?:[A-Za-z_|]+\)' | tr -d '(?:)' | tr '|' '\n' | sort)
keywords=$(sed -En 's/^    \("(\w+)", TokenKind::.*/\1/p' "$2" | sort)
[ -n "$keywords" ]
diff <(echo "$colored") <(echo "$keywords") || { echo "The first are the grammar's keywords, and the second the lexer's."; exit 1; }

starts=$(sed -n '/^fn may_start_antt/,/^}/p' "$3" | grep -oE '"\w+"' | tr -d '"')
[ -n "$starts" ]
for word in $starts; do
  section contracts clause-name | grep -E '"begin"' | grep -qE "(\\\\b|[|:])$word\b" || { echo "No rule for contracts starts with \`$word\`."; exit 1; }
done
